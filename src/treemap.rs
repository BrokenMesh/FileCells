//! The zoomable cell view (squarified treemap).
//!
//! Rendering walks the tree top-down each frame, deriving absolute `f64`
//! screen rects from the precomputed relative layout. Nodes outside the
//! viewport are culled and recursion stops once cells become a few pixels
//! small, so the cost of a frame depends on what is visible, not on the
//! number of files. All cells go into a single vertex mesh.

use crate::app::Action;
use crate::colors;
use crate::layout::{self, Layout};
use crate::scan::{NodeId, Tree, NO_NODE};
use crate::util::{fmt_pct, fmt_size};
use eframe::egui::{
    self, Align, Color32, FontId, Layout as ELayout, Mesh, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind,
};
use std::sync::{mpsc, Arc};

const HEADER_H: f64 = 18.0;
const MAX_ZOOM: f64 = 1e8;
const MAX_LABELS: usize = 4000;

#[derive(Clone, Copy, Debug)]
pub struct R64 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R64 {
    fn from_rect(r: Rect) -> Self {
        Self { x: r.min.x as f64, y: r.min.y as f64, w: r.width() as f64, h: r.height() as f64 }
    }
    #[inline]
    fn right(&self) -> f64 {
        self.x + self.w
    }
    #[inline]
    fn bottom(&self) -> f64 {
        self.y + self.h
    }
    #[inline]
    fn contains(&self, p: Pos2) -> bool {
        let (px, py) = (p.x as f64, p.y as f64);
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    #[inline]
    fn intersects(&self, o: &R64) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    #[inline]
    fn shrink(&self, d: f64) -> R64 {
        R64 { x: self.x + d, y: self.y + d, w: (self.w - 2.0 * d).max(0.0), h: (self.h - 2.0 * d).max(0.0) }
    }
    /// Converts to an `f32` rect, clipped to `clip` so huge zoomed rects stay precise.
    #[inline]
    fn to_rect_clipped(&self, clip: &R64) -> Rect {
        let x0 = self.x.max(clip.x);
        let y0 = self.y.max(clip.y);
        let x1 = self.right().min(clip.right());
        let y1 = self.bottom().min(clip.bottom());
        Rect::from_min_max(Pos2::new(x0 as f32, y0 as f32), Pos2::new(x1.max(x0) as f32, y1.max(y0) as f32))
    }
}

/// Inner rect of a directory into which its children are laid out.
#[inline]
fn content_rect(r: R64) -> (R64, bool) {
    if r.w >= 64.0 && r.h >= 44.0 {
        (R64 { x: r.x + 2.0, y: r.y + HEADER_H, w: r.w - 4.0, h: r.h - HEADER_H - 2.0 }, true)
    } else if r.w >= 8.0 && r.h >= 8.0 {
        (r.shrink(1.0), false)
    } else {
        (r, false)
    }
}

#[inline]
fn child_rect(content: &R64, rel: &layout::RelRect) -> R64 {
    R64 {
        x: content.x + rel.x as f64 * content.w,
        y: content.y + rel.y as f64 * content.h,
        w: rel.w as f64 * content.w,
        h: rel.h as f64 * content.h,
    }
}

/// Camera: the root rect on screen is
/// `panel.min + (fx, fy) * panel.size` with size `z * panel.size`.
#[derive(Clone, Copy, Debug)]
struct Camera {
    z: f64,
    fx: f64,
    fy: f64,
}

impl Camera {
    const HOME: Camera = Camera { z: 1.0, fx: 0.0, fy: 0.0 };

    fn clamped(mut self) -> Self {
        self.z = self.z.clamp(1.0, MAX_ZOOM);
        self.fx = self.fx.clamp(1.0 - self.z, 0.0);
        self.fy = self.fy.clamp(1.0 - self.z, 0.0);
        self
    }

    fn root_rect(&self, panel: &R64) -> R64 {
        R64 { x: panel.x + self.fx * panel.w, y: panel.y + self.fy * panel.h, w: self.z * panel.w, h: self.z * panel.h }
    }

    /// Zoom by `k` keeping the screen point `p` fixed.
    fn zoom_about(self, p: (f64, f64), k: f64, panel: &R64) -> Camera {
        let cx = (p.0 - panel.x) / panel.w;
        let cy = (p.1 - panel.y) / panel.h;
        let z = (self.z * k).clamp(1.0, MAX_ZOOM);
        let k = z / self.z;
        Camera { z, fx: cx - (cx - self.fx) * k, fy: cy - (cy - self.fy) * k }.clamped()
    }

    fn lerp(a: Camera, b: Camera, t: f64) -> Camera {
        // Interpolate the visible window: log of its size, linear center.
        let (aw, bw) = (1.0 / a.z, 1.0 / b.z);
        let w = (aw.ln() + (bw.ln() - aw.ln()) * t).exp();
        let acx = (0.5 - a.fx) / a.z;
        let bcx = (0.5 - b.fx) / b.z;
        let acy = (0.5 - a.fy) / a.z;
        let bcy = (0.5 - b.fy) / b.z;
        let cx = acx + (bcx - acx) * t;
        let cy = acy + (bcy - acy) * t;
        let z = 1.0 / w;
        Camera { z, fx: 0.5 - cx * z, fy: 0.5 - cy * z }.clamped()
    }
}

struct Anim {
    from: Camera,
    to: Camera,
    start: f64,
    dur: f64,
}

struct TextLabel {
    clip: Rect,
    pos: Pos2,
    text: String,
    color: Color32,
    size: f32,
}

pub struct TreemapView {
    cam: Camera,
    anim: Option<Anim>,
    layout: Option<Arc<Layout>>,
    pending: Option<mpsc::Receiver<Layout>>,
    panel: Option<R64>,
    pending_zoom: Option<NodeId>,
    context_node: NodeId,
    /// Folder the view is "in" (breadcrumb, target of zoom out).
    focus: NodeId,
    /// Set by explicit zoom-to; cleared by manual zoom/pan.
    focus_explicit: Option<NodeId>,
    pub show_legend: bool,
}

impl Default for TreemapView {
    fn default() -> Self {
        Self {
            cam: Camera::HOME,
            anim: None,
            layout: None,
            pending: None,
            panel: None,
            pending_zoom: None,
            context_node: NO_NODE,
            focus: Tree::ROOT,
            focus_explicit: None,
            show_legend: true,
        }
    }
}

impl TreemapView {
    pub fn reset(&mut self) {
        let show_legend = self.show_legend;
        *self = Self::default();
        self.show_legend = show_legend;
    }

    pub fn reset_zoom(&mut self, now: f64) {
        self.focus_explicit = None;
        self.animate_to(Camera::HOME, now);
    }

    pub fn zoom_out(&mut self, tree: &Tree, now: f64) {
        let parent = tree.node(self.focus).parent;
        if parent == NO_NODE {
            self.reset_zoom(now);
        } else {
            self.zoom_to(tree, parent, now);
        }
    }

    pub fn zoom_to(&mut self, tree: &Tree, id: NodeId, now: f64) {
        let (Some(panel), Some(layout)) = (self.panel, self.layout.clone()) else {
            self.pending_zoom = Some(id);
            return;
        };
        if id == Tree::ROOT {
            self.reset_zoom(now);
            return;
        }
        self.focus_explicit = Some(id);
        // Pixel paddings/headers make the mapping slightly non-linear: iterate.
        let mut cam = Camera::HOME;
        let target_w = panel.w * 0.96;
        let target_h = panel.h * 0.96;
        for _ in 0..8 {
            let r = node_screen_rect(tree, &layout, id, &cam, &panel);
            if r.w <= 0.0 || r.h <= 0.0 {
                break;
            }
            let k = (target_w / r.w).min(target_h / r.h);
            let c = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            cam = cam.zoom_about(c, k, &panel);
            let r = node_screen_rect(tree, &layout, id, &cam, &panel);
            let dx = (panel.x + panel.w * 0.5) - (r.x + r.w * 0.5);
            let dy = (panel.y + panel.h * 0.5) - (r.y + r.h * 0.5);
            cam.fx += dx / panel.w;
            cam.fy += dy / panel.h;
            cam = cam.clamped();
            if (k - 1.0).abs() < 1e-4 && dx.abs() < 0.5 && dy.abs() < 0.5 {
                break;
            }
        }
        self.animate_to(cam, now);
    }

    fn animate_to(&mut self, to: Camera, now: f64) {
        self.anim = Some(Anim { from: self.cam, to, start: now, dur: 0.35 });
    }

    pub fn show(&mut self, ui: &mut egui::Ui, tree: &Arc<Tree>, selected: NodeId, actions: &mut Vec<Action>) {
        let now = ui.input(|i| i.time);

        // --- toolbar: navigation + breadcrumb of the zoomed folder
        ui.horizontal(|ui| {
            if ui.button("Reset view").on_hover_text("Show everything (Esc)").clicked() {
                actions.push(Action::ResetZoom);
            }
            if ui.button("Zoom out").on_hover_text("Zoom out one level (Backspace)").clicked() {
                actions.push(Action::ZoomOut);
            }
            ui.label(format!("{:.1}×", self.cam.z));
            ui.separator();
            let chain = tree.ancestors(self.focus);
            let skip = chain.len().saturating_sub(6);
            if skip > 0 {
                ui.label("…");
            }
            for (i, &a) in chain.iter().enumerate().skip(skip) {
                if i > skip || skip > 0 {
                    ui.label("›");
                }
                let name = if a == Tree::ROOT { tree.root_path.to_string_lossy().into_owned() } else { tree.name(a).to_owned() };
                if ui.small_button(name).on_hover_text("Zoom here").clicked() {
                    actions.push(Action::ZoomTo(a));
                }
            }
            ui.with_layout(ELayout::right_to_left(Align::Center), |ui| {
                ui.toggle_value(&mut self.show_legend, "Legend");
            });
        });

        if self.show_legend {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                legend_chip(ui, colors::dir_solid_color(), "Folder (small)");
                for c in colors::CATEGORIES.iter().skip(1).chain(colors::CATEGORIES.iter().take(1)) {
                    legend_chip(ui, c.color, c.name);
                }
            });
        }

        let panel_rect = ui.available_rect_before_wrap();
        if panel_rect.width() < 4.0 || panel_rect.height() < 4.0 {
            return;
        }
        let response = ui.allocate_rect(panel_rect, Sense::click_and_drag());
        let panel = R64::from_rect(panel_rect);
        self.panel = Some(panel);

        // --- layout management (recomputed in the background on aspect change)
        let aspect = panel.w / panel.h;
        if let Some(rx) = &self.pending {
            if let Ok(l) = rx.try_recv() {
                self.layout = Some(Arc::new(l));
                self.pending = None;
            }
        }
        match &self.layout {
            None => self.layout = Some(Arc::new(layout::compute(tree, aspect))),
            Some(l) if self.pending.is_none() && ((l.aspect / aspect).ln()).abs() > 0.04 => {
                let (tx, rx) = mpsc::channel();
                let t = tree.clone();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let l = layout::compute(&t, aspect);
                    let _ = tx.send(l);
                    ctx.request_repaint();
                });
                self.pending = Some(rx);
            }
            _ => {}
        }
        let layout = self.layout.clone().expect("layout");

        if let Some(id) = self.pending_zoom.take() {
            self.zoom_to(tree, id, now);
        }

        // --- input: wheel zoom around the cursor, drag to pan
        if response.hovered() {
            let (scroll, zoom, ptr) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.pointer.hover_pos()));
            let k = (scroll as f64 * 0.0022).exp() * zoom as f64;
            if (k - 1.0).abs() > 1e-6 {
                if let Some(p) = ptr {
                    self.anim = None;
                    self.focus_explicit = None;
                    self.cam = self.cam.zoom_about((p.x as f64, p.y as f64), k, &panel);
                }
            }
        }
        if response.dragged_by(PointerButton::Primary) || response.dragged_by(PointerButton::Middle) {
            let d = response.drag_delta();
            if d != egui::Vec2::ZERO {
                self.anim = None;
                self.focus_explicit = None;
                self.cam.fx += d.x as f64 / panel.w;
                self.cam.fy += d.y as f64 / panel.h;
                self.cam = self.cam.clamped();
            }
        }
        if let Some(a) = &self.anim {
            let t = ((now - a.start) / a.dur).clamp(0.0, 1.0);
            let e = 1.0 - (1.0 - t).powi(3);
            self.cam = Camera::lerp(a.from, a.to, e);
            if t >= 1.0 {
                self.cam = a.to;
                self.anim = None;
            } else {
                ui.ctx().request_repaint();
            }
        }

        // --- render
        let pointer = response.hover_pos();
        let (hovered, hovered_rect, sel_rect) = self.paint(ui, tree, &layout, &panel, panel_rect, selected, pointer);
        self.focus = self.focus_explicit.unwrap_or_else(|| containing_folder(tree, &layout, &self.cam, &panel));

        if let Some(r) = sel_rect {
            ui.painter_at(panel_rect).rect_stroke(
                r.to_rect_clipped(&panel.shrink(-2.0)),
                0.0,
                Stroke::new(2.0, Color32::from_rgb(255, 220, 40)),
                StrokeKind::Inside,
            );
        }
        if let Some(r) = hovered_rect {
            ui.painter_at(panel_rect).rect_stroke(
                r.to_rect_clipped(&panel.shrink(-2.0)),
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                StrokeKind::Inside,
            );
        }

        // --- clicks
        if response.clicked() && hovered != NO_NODE {
            actions.push(Action::SelectReveal(hovered));
        }
        if response.double_clicked() && hovered != NO_NODE {
            let n = tree.node(hovered);
            let target = if n.is_dir { hovered } else { n.parent };
            if target != NO_NODE {
                actions.push(Action::ZoomTo(target));
            }
        }
        if response.secondary_clicked() {
            self.context_node = hovered;
            if hovered != NO_NODE {
                actions.push(Action::SelectReveal(hovered));
            }
        }
        let ctx_node = self.context_node;
        response.context_menu(|ui| {
            if ctx_node != NO_NODE {
                crate::app::node_menu(ui, tree, ctx_node, actions);
            }
        });

        if hovered != NO_NODE && !response.dragged() && !response.context_menu_opened() {
            response.on_hover_ui_at_pointer(|ui| {
                hover_info(ui, tree, hovered);
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &egui::Ui,
        tree: &Tree,
        layout: &Layout,
        panel: &R64,
        panel_rect: Rect,
        selected: NodeId,
        pointer: Option<Pos2>,
    ) -> (NodeId, Option<R64>, Option<R64>) {
        let painter = ui.painter_at(panel_rect);
        let sel_chain = if selected != NO_NODE { tree.ancestors(selected) } else { Vec::new() };

        let mut mesh = Mesh::default();
        mesh.reserve_vertices(4096);
        let mut labels: Vec<TextLabel> = Vec::new();
        let mut hovered = NO_NODE;
        let mut hovered_rect = None;
        let mut sel_rect = None;

        let mut stack: Vec<(NodeId, R64, usize)> = vec![(Tree::ROOT, self.cam.root_rect(panel), 0)];
        while let Some((id, r, depth)) = stack.pop() {
            if !r.intersects(panel) {
                continue;
            }
            let node = tree.node(id);
            if let Some(p) = pointer {
                if r.contains(p) {
                    hovered = id;
                    hovered_rect = Some(r);
                }
            }
            if depth < sel_chain.len() && sel_chain[depth] == id {
                sel_rect = Some(r);
            }
            let clipped = r.to_rect_clipped(panel);

            if node.is_dir {
                let recurse = node.child_count > 0 && node.size > 0 && r.w >= 8.0 && r.h >= 8.0;
                if !recurse {
                    shaded_quad(&mut mesh, clipped, colors::dir_solid_color());
                    continue;
                }
                let frame = colors::dir_frame_color(depth);
                mesh.add_colored_rect(clipped, frame);
                let (content, header) = content_rect(r);
                mesh.add_colored_rect(content.to_rect_clipped(panel), colors::scale(frame, 0.55));
                if header && labels.len() < MAX_LABELS {
                    let hr = R64 { x: r.x + 4.0, y: r.y, w: r.w - 8.0, h: HEADER_H };
                    if hr.intersects(panel) {
                        let name = if id == Tree::ROOT { tree.root_path.to_string_lossy() } else { tree.name(id).into() };
                        // Keep the header text visible when the folder is wider than the screen.
                        let x = hr.x.max(panel.x + 4.0).min(hr.right() - 40.0);
                        labels.push(TextLabel {
                            clip: hr.to_rect_clipped(panel),
                            pos: Pos2::new(x as f32, (r.y + 2.0) as f32),
                            text: format!("{}   {}  ({})", name, fmt_size(node.size), fmt_pct(tree.fraction_of_parent(id))),
                            color: Color32::from_rgb(235, 238, 245),
                            size: 12.5,
                        });
                    }
                }
                for cid in tree.children(id) {
                    let cr = child_rect(&content, &layout.rects[cid as usize]);
                    // Children are sorted by size, so their areas are sorted too.
                    if cr.w * cr.h < 1.0 {
                        break;
                    }
                    if cr.w < 0.5 || cr.h < 0.5 || !cr.intersects(panel) {
                        continue;
                    }
                    stack.push((cid, cr, depth + 1));
                }
            } else {
                let c = colors::file_color(node.category);
                if r.w >= 5.0 && r.h >= 5.0 {
                    mesh.add_colored_rect(clipped, colors::scale(c, 0.45));
                    shaded_quad(&mut mesh, r.shrink(1.0).to_rect_clipped(panel), c);
                } else {
                    shaded_quad(&mut mesh, clipped, c);
                }
                if r.w >= 44.0 && r.h >= 15.0 && labels.len() < MAX_LABELS {
                    let tc = colors::text_color_on(c);
                    let x = r.x.max(panel.x) + 3.0;
                    let y = r.y.max(panel.y) + 2.0;
                    let mut text = tree.name(id).to_owned();
                    if r.h >= 30.0 {
                        text.push('\n');
                        text.push_str(&fmt_size(node.size));
                    }
                    labels.push(TextLabel {
                        clip: r.shrink(2.0).to_rect_clipped(panel),
                        pos: Pos2::new(x as f32, y as f32),
                        text,
                        color: tc,
                        size: 11.5,
                    });
                }
            }
        }

        painter.add(egui::Shape::mesh(mesh));
        for l in labels {
            let galley = painter.layout_no_wrap(l.text, FontId::proportional(l.size), l.color);
            painter.with_clip_rect(l.clip.intersect(panel_rect)).galley(l.pos, galley, l.color);
        }
        (hovered, hovered_rect, sel_rect)
    }
}

fn shaded_quad(mesh: &mut Mesh, r: Rect, c: Color32) {
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(r.left_top(), colors::scale(c, 1.22));
    mesh.colored_vertex(r.right_top(), colors::scale(c, 1.02));
    mesh.colored_vertex(r.left_bottom(), colors::scale(c, 0.92));
    mesh.colored_vertex(r.right_bottom(), colors::scale(c, 0.68));
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i + 2, i + 1, i + 3);
}

fn node_screen_rect(tree: &Tree, layout: &Layout, id: NodeId, cam: &Camera, panel: &R64) -> R64 {
    let chain = tree.ancestors(id);
    let mut r = cam.root_rect(panel);
    for &c in chain.iter().skip(1) {
        let (content, _) = content_rect(r);
        r = child_rect(&content, &layout.rects[c as usize]);
    }
    r
}

/// Deepest folder whose cell contains the whole visible area.
fn containing_folder(tree: &Tree, layout: &Layout, cam: &Camera, panel: &R64) -> NodeId {
    let center = Pos2::new((panel.x + panel.w * 0.5) as f32, (panel.y + panel.h * 0.5) as f32);
    let mut id = Tree::ROOT;
    let mut r = cam.root_rect(panel);
    'outer: loop {
        let (content, _) = content_rect(r);
        for cid in tree.children(id) {
            let cr = child_rect(&content, &layout.rects[cid as usize]);
            if cr.w * cr.h < 1.0 {
                break;
            }
            if cr.contains(center) {
                let covers = cr.x <= panel.x + 1.0
                    && cr.right() >= panel.right() - 1.0
                    && cr.y <= panel.y + 1.0
                    && cr.bottom() >= panel.bottom() - 1.0;
                if tree.node(cid).is_dir && covers {
                    id = cid;
                    r = cr;
                    continue 'outer;
                }
                break 'outer;
            }
        }
        break;
    }
    id
}

fn legend_chip(ui: &mut egui::Ui, c: Color32, name: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, c);
    ui.label(egui::RichText::new(name).small());
    ui.add_space(6.0);
}

pub fn hover_info(ui: &mut egui::Ui, tree: &Tree, id: NodeId) {
    let n = tree.node(id);
    let name = if id == Tree::ROOT { tree.root_path.to_string_lossy().into_owned() } else { tree.name(id).to_owned() };
    ui.strong(name);
    ui.label(tree.path(id).to_string_lossy());
    ui.separator();
    egui::Grid::new("tip").num_columns(2).show(ui, |ui| {
        ui.label("Size");
        ui.label(format!("{}  ({} bytes)", fmt_size(n.size), crate::util::fmt_count(n.size)));
        ui.end_row();
        ui.label("Of parent");
        ui.label(fmt_pct(tree.fraction_of_parent(id)));
        ui.end_row();
        ui.label("Of total");
        ui.label(fmt_pct(tree.fraction_of_root(id)));
        ui.end_row();
        if n.is_dir {
            ui.label("Contains");
            ui.label(format!(
                "{} files, {} folders",
                crate::util::fmt_count(n.files),
                crate::util::fmt_count(n.dirs)
            ));
            ui.end_row();
        } else {
            ui.label("Type");
            ui.label(colors::CATEGORIES[n.category as usize].name);
            ui.end_row();
        }
    });
}
