//! Virtualized tree table: only visible rows are laid out.

use crate::app::Action;
use crate::colors;
use crate::scan::{NodeId, Tree, NO_NODE};
use crate::util::{fmt_count, fmt_pct, fmt_size};
use eframe::egui::{self, Align, Color32, Key, Layout, Sense};
use egui_extras::{Column, TableBuilder};

const ROW_H: f32 = 18.0;
const INDENT: f32 = 14.0;

#[derive(Default)]
pub struct TreeView {
    expanded: Vec<bool>,
    rows: Vec<(NodeId, u16)>,
    dirty: bool,
    scroll_to: Option<NodeId>,
}

impl TreeView {
    pub fn reset(&mut self, tree: &Tree) {
        self.expanded = vec![false; tree.len()];
        self.expanded[Tree::ROOT as usize] = true;
        self.rows.clear();
        self.dirty = true;
        self.scroll_to = None;
    }

    fn rebuild(&mut self, tree: &Tree) {
        self.rows.clear();
        let mut stack: Vec<(NodeId, u16)> = vec![(Tree::ROOT, 0)];
        while let Some((id, d)) = stack.pop() {
            self.rows.push((id, d));
            if self.expanded[id as usize] {
                for c in tree.children(id).rev() {
                    stack.push((c, d + 1));
                }
            }
        }
        self.dirty = false;
    }

    fn ensure_rows(&mut self, tree: &Tree) {
        if self.dirty || self.expanded.len() != tree.len() {
            if self.expanded.len() != tree.len() {
                self.reset(tree);
            }
            self.rebuild(tree);
        }
    }

    fn row_of(&self, id: NodeId) -> Option<usize> {
        self.rows.iter().position(|&(r, _)| r == id)
    }

    /// Expands all ancestors of `id` and scrolls it into view.
    pub fn reveal(&mut self, tree: &Tree, id: NodeId) {
        if self.expanded.len() != tree.len() {
            self.reset(tree);
        }
        let mut cur = tree.node(id).parent;
        while cur != NO_NODE {
            if !self.expanded[cur as usize] {
                self.expanded[cur as usize] = true;
                self.dirty = true;
            }
            cur = tree.node(cur).parent;
        }
        self.scroll_to = Some(id);
    }

    pub fn toggle(&mut self, id: NodeId) {
        if let Some(e) = self.expanded.get_mut(id as usize) {
            *e = !*e;
            self.dirty = true;
        }
    }

    fn set_expanded(&mut self, id: NodeId, v: bool) {
        if self.expanded[id as usize] != v {
            self.expanded[id as usize] = v;
            self.dirty = true;
        }
    }

    /// Arrow-key navigation. Returns the new selection.
    pub fn key_nav(&mut self, ctx: &egui::Context, tree: &Tree, selected: NodeId) -> Option<NodeId> {
        self.ensure_rows(tree);
        if self.rows.is_empty() {
            return None;
        }
        let (up, down, left, right, pgup, pgdn) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::PageUp),
                i.key_pressed(Key::PageDown),
            )
        });
        if !(up || down || left || right || pgup || pgdn) {
            return None;
        }
        let Some(idx) = self.row_of(selected) else {
            self.scroll_to = Some(self.rows[0].0);
            return Some(self.rows[0].0);
        };
        let last = self.rows.len() - 1;
        let node = tree.node(selected);
        let new = if down {
            self.rows[(idx + 1).min(last)].0
        } else if up {
            self.rows[idx.saturating_sub(1)].0
        } else if pgdn {
            self.rows[(idx + 20).min(last)].0
        } else if pgup {
            self.rows[idx.saturating_sub(20)].0
        } else if right {
            if node.is_dir && node.child_count > 0 {
                if self.expanded[selected as usize] {
                    node.first_child
                } else {
                    self.set_expanded(selected, true);
                    selected
                }
            } else {
                selected
            }
        } else if self.expanded[selected as usize] && node.is_dir && selected != Tree::ROOT {
            self.set_expanded(selected, false);
            selected
        } else if node.parent != NO_NODE {
            node.parent
        } else {
            selected
        };
        self.scroll_to = Some(new);
        Some(new)
    }

    pub fn collapse_all(&mut self, tree: &Tree) {
        self.reset(tree);
    }

    pub fn expand_all(&mut self, tree: &Tree) {
        self.expanded = tree.nodes.iter().map(|n| n.is_dir && n.child_count > 0).collect();
        self.dirty = true;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, tree: &Tree, selected: NodeId, actions: &mut Vec<Action>) {
        // Small toolbar, same height as the cell view's toolbar.
        ui.horizontal(|ui| {
            if ui.button("Collapse all").on_hover_text("Fold every folder").clicked() {
                self.collapse_all(tree);
                self.scroll_to = Some(Tree::ROOT);
            }
            if ui
                .button("Expand all")
                .on_hover_text("Unfold every folder (can be millions of rows)")
                .clicked()
            {
                self.expand_all(tree);
                if selected != NO_NODE {
                    self.scroll_to = Some(selected);
                }
            }
        });
        ui.add_space(2.0);

        self.ensure_rows(tree);
        let scroll_row = self.scroll_to.take().and_then(|id| self.row_of(id));
        let rows = &self.rows;
        let expanded = &self.expanded;

        // The Name column takes whatever width is left, the others are fixed.
        // When the panel gets narrow the count columns are dropped, so the
        // table never forces the panel to stay wide.
        let width = ui.available_width();
        let ncols = if width >= 440.0 {
            5
        } else if width >= 300.0 {
            3
        } else {
            2
        };
        let mut tb = TableBuilder::new(ui)
            .id_salt(("tree_table", ncols))
            .striped(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(60.0).clip(true))
            .column(Column::exact(70.0).clip(true));
        if ncols >= 3 {
            tb = tb.column(Column::exact(88.0).clip(true));
        }
        if ncols >= 5 {
            tb = tb.column(Column::exact(70.0).clip(true)).column(Column::exact(58.0).clip(true));
        }
        tb = tb.min_scrolled_height(0.0);
        if let Some(r) = scroll_row {
            tb = tb.scroll_to_row(r, Some(Align::Center));
        }

        tb.header(20.0, |mut h| {
            h.col(|ui| {
                ui.strong("Name");
            });
            h.col(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.strong("Size"));
            });
            if ncols >= 3 {
                h.col(|ui| {
                    ui.strong("% of parent");
                });
            }
            if ncols >= 5 {
                h.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.strong("Files"));
                });
                h.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.strong("Folders"));
                });
            }
        })
        .body(|body| {
            body.rows(ROW_H, rows.len(), |mut row| {
                let (id, depth) = rows[row.index()];
                let node = *tree.node(id);
                row.set_selected(id == selected);

                row.col(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    ui.add_space(depth as f32 * INDENT);
                    let (er, eresp) = ui.allocate_exact_size(egui::vec2(12.0, ROW_H), Sense::click());
                    if node.is_dir && node.child_count > 0 {
                        let open = expanded[id as usize];
                        let c = if eresp.hovered() { Color32::WHITE } else { ui.visuals().text_color() };
                        let m = er.center();
                        let pts = if open {
                            vec![m + egui::vec2(-4.0, -2.0), m + egui::vec2(4.0, -2.0), m + egui::vec2(0.0, 3.0)]
                        } else {
                            vec![m + egui::vec2(-2.0, -4.0), m + egui::vec2(3.0, 0.0), m + egui::vec2(-2.0, 4.0)]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(pts, c, egui::Stroke::NONE));
                        if eresp.clicked() {
                            actions.push(Action::ToggleExpand(id));
                        }
                    }
                    let (ir, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                    if node.is_dir {
                        let folder = Color32::from_rgb(226, 186, 84);
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(ir.min + egui::vec2(0.0, 1.0), egui::vec2(6.0, 3.0)),
                            1.0,
                            folder,
                        );
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(ir.min + egui::vec2(0.0, 3.0), egui::vec2(12.0, 8.0)),
                            1.0,
                            folder,
                        );
                    } else {
                        ui.painter().rect_filled(ir.shrink(1.0), 2.0, colors::file_color(node.category));
                    }
                    let name = if id == Tree::ROOT { tree.root_path.to_string_lossy() } else { tree.name(id).into() };
                    let mut text = egui::RichText::new(name);
                    if node.error {
                        text = text.color(Color32::from_rgb(240, 110, 100));
                    }
                    let resp = ui.add(egui::Label::new(text).truncate().selectable(false));
                    if node.error {
                        resp.on_hover_text("Access denied / could not be read");
                    }
                });
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(fmt_size(node.size));
                    });
                });
                if ncols >= 3 {
                    row.col(|ui| {
                    let frac = tree.fraction_of_parent(id);
                    let w = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H - 4.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(r, 2.0, Color32::from_gray(40));
                    let mut fill = r;
                    fill.set_width((r.width() * frac as f32).max(0.0));
                    p.rect_filled(fill, 2.0, Color32::from_rgb(56, 120, 200));
                    p.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        fmt_pct(frac),
                        egui::FontId::proportional(11.5),
                        Color32::from_gray(235),
                    );
                    });
                }
                if ncols >= 5 {
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(fmt_count(node.files));
                        });
                    });
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if node.is_dir {
                                ui.label(fmt_count(node.dirs));
                            }
                        });
                    });
                }

                let resp = row.response();
                if resp.clicked() || resp.secondary_clicked() {
                    actions.push(Action::Select(id));
                }
                if resp.double_clicked() {
                    if node.is_dir {
                        actions.push(Action::ToggleExpand(id));
                    } else {
                        actions.push(Action::Open(id));
                    }
                }
                resp.context_menu(|ui| crate::app::node_menu(ui, tree, id, actions));
            });
        });
    }
}
